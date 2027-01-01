//! Actual WebKit downloads. Every destination is inside this test's pages.
use super::*;
use aluminium_core::{
    DownloadsMissed, DownloadsMissedReason, WebDownloadFailure as Failure,
    WebDownloadState as State,
};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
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
    pending: Arc<AtomicBool>,
    attachments: Arc<AtomicUsize>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.release.store(true, Ordering::Release);
        self.pending.store(true, Ordering::Release);
    }
}
fn server() -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let stop = Arc::new(AtomicBool::new(false));
    let release = Arc::new(AtomicBool::new(false));
    let pending = Arc::new(AtomicBool::new(false));
    let attachments = Arc::new(AtomicUsize::new(0));
    let hits = attachments.clone();
    let headers = pending.clone();
    let (done, gate) = (stop.clone(), release.clone());
    std::thread::spawn(move || {
        while !done.load(Ordering::Acquire) {
            let Ok((mut stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            // On macOS the stream inherits the listener's nonblocking mode.
            stream.set_nonblocking(false).unwrap();
            let release = gate.clone();
            let pending = headers.clone();
            let attachments = hits.clone();
            std::thread::spawn(move || {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                // TCP can split even the request line across reads.
                let mut lines = BufReader::new((&mut stream).take(16384)).lines();
                let Some(Ok(request)) = lines.next() else {
                    return;
                };
                if !lines.any(|line| matches!(line, Ok(s) if s.is_empty())) {
                    return;
                }
                let path = request.split_whitespace().nth(1).unwrap_or("");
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
                    while !pending.load(Ordering::Acquire) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
                if path.starts_with("/attachment?") {
                    attachments.fetch_add(1, Ordering::Release);
                }
                let path = path.split('?').next().unwrap();
                let (mime, extra, body) = match path {
                    "/sender" => (
                        "text/html",
                        "",
                        r#"<script>
                            onmessage = event => {
                                const link = document.createElement('a');
                                link.href = event.data;
                                link.target = '_top';
                                link.click();
                            };
                        </script>"#,
                    ),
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
                    while !release.load(Ordering::Acquire) {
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
        pending,
        attachments,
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
    held: RefCell<Vec<aluminium_core::DownloadRequest>>,
    others: RefCell<Vec<Download>>,
    running_others: std::cell::Cell<usize>,
    cancelled: std::cell::Cell<usize>,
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
    browser_with_limits(overwrite, visible, dir, DownloadLimits::default())
}
fn browser_with_limits(
    overwrite: bool,
    visible: Signal<bool>,
    dir: Pages,
    limits: DownloadLimits,
) -> Browser {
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
            let limits = limits.clone();
            Column::new()
                .child(Text::new("Files"))
                .child(show(
                    move || visible.get(),
                    move || {
                        let loaded = l.clone();
                        let (policy, events, errors) = (l.clone(), l.clone(), l.clone());
                        let file = file.clone();
                        WebView::new(url.clone())
                            .download_limits(limits.clone())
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
                                if request.url().contains("/attachment?") {
                                    events.held.borrow_mut().push(request);
                                    return;
                                }
                                if request.url().contains("/slow?") {
                                    let mut others = events.others.borrow_mut();
                                    let weak = Rc::downgrade(&events);
                                    let started = std::cell::Cell::new(false);
                                    let path = file.with_extension(others.len().to_string());
                                    others.push(request.save_to(path).on_change(move |s| {
                                        let l = weak.upgrade().unwrap();
                                        match s {
                                            State::Running { .. } => {
                                                if !started.replace(true) {
                                                    l.running_others
                                                        .set(l.running_others.get() + 1);
                                                }
                                            }
                                            State::Cancelled => {
                                                l.cancelled.set(l.cancelled.get() + 1)
                                            }
                                            _ => panic!("unexpected end {s:?}"),
                                        }
                                    }));
                                    return;
                                }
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
        let ends = self.log.ends.take();
        assert!(
            matches!(ends.as_slice(), [State::Finished { .. }]),
            "download failed: {ends:?}"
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
    b.driver.run_for(Duration::from_millis(400));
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
    // Each in a folder of its own: the next panel is still in the last one's
    // when it comes up.
    for _ in 0..3 {
        let mut b = browser(false);
        fs::write(&b.target, "old").unwrap();
        b.log.ask.set(true);
        b.driver
            .respond_to_next_file_dialog(Some(vec![b.target.clone()]))
            .unwrap();
        b.js(BLOB);
        b.finish();
    }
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
    let window = p.driver.window(WindowId(1)).unwrap();
    let shown = p.driver.presented_dialogs().len();
    p.driver.respond_to_next_file_dialog(None).unwrap();
    p.js(BLOB);
    assert!(p.driver.pump_until(WAIT, |d| {
        d.presented_dialogs().len() == shown + 1 && window.attachedSheet().is_none()
    }));
    p.driver.run_for(Duration::from_millis(300));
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
        // Gone with the view, though WebKit may still be making the file.
        assert!(!stage.exists());
        b.server.release.store(true, Ordering::Release);
        // Nothing comes of the rest that the server sends.
        b.driver.run_for(Duration::from_millis(500));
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

// A later click can supersede an earlier one even in separate turns.
// The server is still holding every live transfer, so any difference
// between slots and transfers must disappear without a completion.
fn wait_for_conversions(driver: &mut MacosTestDriver, id: WidgetId) {
    assert!(
        driver.pump_until(Duration::from_secs(5), |d| {
            d.web_view_download_slots_used(id).unwrap() == d.web_view_downloads_live(id).unwrap()
        }),
        "slots {:?}, live {:?}, ended {:?}",
        driver.web_view_download_slots_used(id),
        driver.web_view_downloads_live(id),
        driver.web_view_downloads_ended(id)
    );
}

// Before macOS 27 WebKit can ask about every click in a single script
// but turn only the last one into a WKDownload. Give each its own turn
// while the server holds all the responses before their headers.
fn start_pending(
    driver: &mut MacosTestDriver,
    id: WidgetId,
    in_frame: bool,
    limit: usize,
    clicks: usize,
) {
    let send = r#"window.sendFile = i => {
        const a = document.createElement('a');
        a.download = 'file';
        a.href = '/pending/' + i;
        a.click();
    };"#;
    let target = if in_frame {
        let setup = format!(
            r#"(() => {{
            const frame = document.createElement('iframe');
            frame.srcdoc = `<script>{send}</script>`;
            document.body.append(frame);
        }})()"#
        );
        driver.evaluate_js(id, &setup, WAIT).unwrap();
        let deadline = std::time::Instant::now() + WAIT;
        while driver
            .evaluate_js(id, "typeof frames[0]?.sendFile", WAIT)
            .unwrap()
            != "function"
        {
            assert!(
                std::time::Instant::now() < deadline,
                "download frame did not load"
            );
            driver.pump(Duration::from_millis(50));
        }
        "frames[0]"
    } else {
        driver
            .evaluate_js(id, &format!("(() => {{ {send} }})()"), WAIT)
            .unwrap();
        "window"
    };
    let mut previous = driver.web_view_downloads_live(id).unwrap();
    for i in 0..clicks {
        driver.pump(Duration::from_millis(150));
        let used = driver.web_view_download_slots_used(id).unwrap();
        assert!(
            used <= limit,
            "{used} slots before click {i}, limit {limit}"
        );
        if used == limit && driver.web_view_downloads_live(id).unwrap() < limit {
            wait_for_conversions(driver, id);
        }
        driver
            .evaluate_js(id, &format!("{target}.sendFile({i})"), WAIT)
            .unwrap();
        let live = driver.web_view_downloads_live(id).unwrap();
        assert!(
            live >= previous,
            "live transfers fell from {previous} to {live} at click {i}, ended {:?}",
            driver.web_view_downloads_ended(id)
        );
        previous = live;
        assert!(live <= limit, "{live} live after click {i}, limit {limit}");
    }
    assert!(
        driver.pump_until(WAIT, |d| d.web_view_downloads_live(id) == Some(limit)),
        "expected {limit} live after {clicks} clicks, got {:?}, ended {:?}, WebKit URL {:?}, loading {:?}, load failures {:?}",
        driver.web_view_downloads_live(id),
        driver.web_view_downloads_ended(id),
        driver.web_view_url(id),
        driver.web_view_loading(id),
        driver.web_view_failures_reported(id)
    );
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
    start_pending(&mut driver, id, false, 2, 20);
    driver.run_for(Duration::from_millis(500));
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
    b.server.pending.store(true, Ordering::Release);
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
    start_pending(&mut driver, id, true, 6, 20);
    driver.run_for(Duration::from_millis(300));
    assert_eq!(driver.web_view_downloads_live(id), Some(6));
    driver.evaluate_js(id, BLOB, WAIT).unwrap();
    assert!(driver.pump_until(WAIT, |_| export.get().is_some()));
    assert_eq!(export.get(), Some(true));
    assert!(driver.pump_until(WAIT, |d| d.web_view_downloads_live(id) == Some(6)));
    url.set("about:blank".into());
    driver.apply(driver.core().flush());
    assert_eq!(driver.web_view_downloads_live(id), Some(0));
}

fn survives(limit: usize, remaining: usize, stress: impl FnOnce(&mut Browser)) {
    let mut b = browser_with_limits(
        false,
        signal(true),
        pages(),
        DownloadLimits {
            live: limit,
            ..Default::default()
        },
    );
    b.slow();
    assert!(b.driver.pump_until(WAIT, |_| b.log.running.get()));
    let stage = b.stage();
    // The server holds the second half of this file throughout the burst.
    stress(&mut b);
    b.driver.run_for(Duration::from_millis(300));
    assert_eq!(b.driver.web_view_downloads_live(b.id), Some(1 + remaining));
    assert!(b.log.ends.borrow().is_empty());
    b.server.release.store(true, Ordering::Release);
    b.wait();
    assert!(
        matches!(b.log.ends.borrow().as_slice(), [State::Finished { .. }]),
        "{:?}",
        b.log.ends
    );
    assert_eq!(b.log.questions.borrow().len(), 1);
    assert!(b.log.failures.borrow().is_empty());
    let bytes = fs::read(&b.target).unwrap();
    assert_eq!(bytes.len(), 65536);
    assert!(bytes[..32768].iter().all(|v| *v == 1));
    assert!(bytes[32768..].iter().all(|v| *v == 2));
    assert!(!stage.exists());
    assert_eq!(b.driver.web_view_downloads_live(b.id), Some(remaining));
    close(&mut b.driver, true);
    assert_eq!(b.driver.web_view_downloads_live(b.id), Some(0));
}

pub(super) fn survives_excess() {
    survives(8, 5, |b| start_pending(&mut b.driver, b.id, true, 6, 50));
}

pub(super) fn survives_one_turn() {
    survives(8, 7, |b| {
        b.js(r#"(() => {
            for (let i = 0; i < 50; i++) {
                const a = document.createElement('a');
                a.download = 'burst';
                a.href = '/pending/burst-' + i;
                a.click();
            }
        })()"#);
        // At least one of the clicks must start alongside the original file,
        // even on WebKit versions that discard all but the last click.
        let id = b.id;
        let started = |d: &MacosTestDriver| d.web_view_downloads_live(id) >= Some(2);
        assert!(b.driver.pump_until(WAIT, started), "none after one turn");
        b.driver.run_for(Duration::from_millis(500));
        let live = b.driver.web_view_downloads_live(b.id).unwrap();
        assert!((2..=8).contains(&live), "{live} transfers after one turn");
        // A transfer refused after conversion no longer counts as live.
        let started = b.driver.web_view_downloads_started(b.id).unwrap();
        assert!(started <= 8, "{started} transfers started after one turn");
        assert!(b.log.ends.borrow().is_empty());
        // WebKit may discard earlier clicks. Their unused slots must
        // be available to later downloads, even in the same document.
        wait_for_conversions(&mut b.driver, b.id);
        start_pending(&mut b.driver, b.id, false, 8, 12);
        assert_eq!(b.driver.web_view_downloads_started(b.id), Some(8));
    });
}

pub(super) fn survives_attachments() {
    // Leave connections free for further requests while two attachments
    // wait for destinations and the original file is still downloading.
    survives(4, 2, |b| {
        b.js(r#"(() => {
            for (let i = 0; i < 50; i++) {
                const frame = document.createElement('iframe');
                frame.src = '/attachment?' + i;
                document.body.append(frame);
            }
        })()"#);
        assert!(
            b.driver
                .pump_until(WAIT, |_| b.server.attachments.load(Ordering::Acquire) == 50
                    && b.log.held.borrow().len() == 2),
            "requests {}, held {}",
            b.server.attachments.load(Ordering::Acquire),
            b.log.held.borrow().len()
        );
        // A fresh request to the same host must still finish before we
        // release any of the three transfers.
        b.js("fetch('/check').then(r => r.text()).then(s => window.checked = s)");
        let deadline = std::time::Instant::now() + WAIT;
        while b.js("window.checked") != "abc" {
            assert!(
                std::time::Instant::now() < deadline,
                "same-host fetch stalled"
            );
            b.driver.pump(Duration::from_millis(50));
        }
        assert_eq!(b.log.held.borrow().len(), 2);
        assert_eq!(b.driver.web_view_downloads_started(b.id), Some(3));
    });
}

pub(super) fn survives_cancels() {
    survives(8, 0, |b| {
        for i in 0..4 {
            b.js(&format!("location.href='/slow?{i}'"));
            assert!(b
                .driver
                .pump_until(WAIT, |_| b.log.running_others.get() == i + 1));
        }
        assert_eq!(b.driver.web_view_downloads_live(b.id), Some(5));
        for other in b.log.others.borrow().iter() {
            other.cancel();
        }
        b.driver.apply(b.driver.core().flush());
        assert!(b.driver.pump_until(WAIT, |_| b.log.cancelled.get() == 4));
    });
}

/// Forty clicks in frames that are gone before WebKit starts anything.
const DISCARD: &str = r#"(() => {
    for (let i = 0; i < 40; ++i) {
        const f = document.createElement('iframe');
        document.body.append(f);
        const link = f.contentDocument.createElement('a');
        link.download = 'discarded';
        link.href = '/pending/discarded-' + i;
        link.click();
        f.remove();
    }
})()"#;

pub(super) fn removed_frames() {
    let server = server();
    let first = signal(format!("{}/page?first", server.base));
    let second = signal(format!("{}/page?second", server.base));
    let mut driver = driver(App::new().window(Window::new("Slots", move || {
        Column::new()
            .child(WebView::new(move || first.get()).height(140.0))
            .child(
                WebView::new(move || second.get())
                    .height(140.0)
                    .download_limits(DownloadLimits {
                        live_in_app: 4,
                        ..Default::default()
                    }),
            )
            .into()
    })));
    let find = |d: &MacosTestDriver, page: &str| {
        d.widget_ids().into_iter().find(|&id| {
            d.web_view_url(id).is_some_and(|url| url.ends_with(page))
                && d.web_view_loading(id) == Some(false)
        })
    };
    assert!(driver.pump_until(WAIT, |d| find(d, "?first").is_some()
        && find(d, "?second").is_some()));
    let a = find(&driver, "?first").unwrap();
    let b = find(&driver, "?second").unwrap();
    driver.evaluate_js(a, DISCARD, WAIT).unwrap();
    driver.run_for(Duration::from_millis(200));
    assert_eq!(driver.web_view_downloads_live(a), Some(0));
    wait_for_conversions(&mut driver, a);
    assert_eq!(driver.web_view_download_slots_used(a), Some(0));
    start_pending(&mut driver, b, true, 3, 6);
    // An app load must also clear reservations without waiting for expiry.
    driver.evaluate_js(a, DISCARD, WAIT).unwrap();
    driver.run_for(Duration::from_millis(100));
    first.set(format!("{}/page?next", server.base));
    driver.apply(driver.core().flush());
    assert_eq!(driver.web_view_download_slots_used(a), Some(0));
    assert!(driver.pump_until(WAIT, |d| find(d, "?next") == Some(a)));
    second.set("about:blank".into());
    driver.apply(driver.core().flush());
    start_pending(&mut driver, a, false, 8, 12);
    close(&mut driver, true);
}

pub(super) fn frame_targets_top() {
    let other = server();
    let mut b = browser_with_limits(
        false,
        signal(true),
        pages(),
        DownloadLimits {
            live: 4,
            ..Default::default()
        },
    );
    b.js(&format!(
        r#"(() => {{
        const frame = document.createElement('iframe');
        frame.onload = () => window.ready = true;
        frame.src = '{}/sender';
        document.body.append(frame);
    }})()"#,
        other.base
    ));
    let deadline = std::time::Instant::now() + WAIT;
    while b.js("window.ready") != "true" {
        assert!(std::time::Instant::now() < deadline);
        b.driver.pump(Duration::from_millis(50));
    }
    // The destination is on the app's own origin. The initiating frame isn't.
    for i in 0..22 {
        b.js(&format!(
            "frames[0].postMessage('{}/attachment?{i}', '*')",
            b.server.base
        ));
        assert!(
            b.driver
                .pump_until(WAIT, |_| b.server.attachments.load(Ordering::Acquire) > i),
            "request {i}, held {}",
            b.log.held.borrow().len()
        );
        b.driver.pump(Duration::from_millis(100));
    }
    assert!(b
        .driver
        .pump_until(WAIT, |_| b.log.held.borrow().len() == 3));
    b.driver.run_for(Duration::from_millis(300));
    assert_eq!(b.log.held.borrow().len(), 3);
    assert!(b.log.held.borrow().iter().all(|r| !r.trusted()));
    assert_eq!(b.driver.web_view_downloads_started(b.id), Some(3));
    close(&mut b.driver, true);
}

pub(super) fn cross_origin_link() {
    let other = server();
    let mut b = browser_with_limits(
        false,
        signal(true),
        pages(),
        DownloadLimits {
            live: 4,
            ..Default::default()
        },
    );
    for i in 0..8 {
        b.js(&format!(
            r#"(() => {{
            const link = document.createElement('a');
            link.href = '{}/attachment?{i}';
            link.download = 'attachment';
            link.click();
        }})()"#,
            other.base
        ));
        b.driver.run_for(Duration::from_millis(100));
    }
    assert!(b
        .driver
        .pump_until(WAIT, |_| b.log.held.borrow().len() == 3));
    assert!(b.log.held.borrow().iter().all(|r| !r.trusted()));
    // Also exercise the action path directly. WebKit can ignore the
    // download attribute on a cross-origin link and use response policy.
    let forced = format!("{}/forced", other.base);
    b.js(&format!("location.href='{forced}'"));
    assert!(b
        .driver
        .pump_until(WAIT, |_| b.log.navigations.borrow().contains(&forced)));
    b.driver.run_for(Duration::from_millis(300));
    assert_eq!(b.driver.web_view_downloads_started(b.id), Some(3));
    close(&mut b.driver, true);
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
    p.driver.run_for(Duration::from_millis(500));
    assert_eq!(p.driver.presented_dialogs().len(), 1);
    assert!(p.driver.last_file_panel().is_some());
    close(&mut p.driver, true);
    assert!(p
        .driver
        .pump_until(WAIT, |_| window.attachedSheet().is_none()));
}

/// Every click of a page ends as a transfer or in a report, on every macOS:
/// before 27 WebKit starts only the last of a turn and drops the others, from
/// 27 on the limit refuses what is above it.
pub(super) fn missed() {
    let server = server();
    let url = signal(format!("{}/page", server.base));
    let visible = signal(true);
    let heard: Rc<RefCell<Vec<DownloadsMissed>>> = Rc::default();
    let log = heard.clone();
    let mut driver = driver(App::new().window(Window::new("Missed", move || {
        let log = log.clone();
        Column::new()
            .child(show(
                move || visible.get(),
                move || {
                    let log = log.clone();
                    WebView::new(move || url.get())
                        .on_downloads_missed(move |m| log.borrow_mut().push(m))
                        .into()
                },
            ))
            .into()
    })));
    let id = only(&driver, WidgetKind::WebView);
    let loaded = |d: &MacosTestDriver, page: &str| {
        d.web_view_url(id).is_some_and(|u| u.ends_with(page))
            && d.web_view_loading(id) == Some(false)
    };
    assert!(driver.pump_until(WAIT, |d| loaded(d, "/page")));
    let count = || heard.borrow().iter().map(|m| m.count).sum::<u32>();
    // All missed downloads are counted, and none twice.
    let settle = |driver: &mut MacosTestDriver, clicks: u32| {
        let all = driver.pump_until(WAIT, |d| {
            count() + d.web_view_downloads_live(id).unwrap() as u32 == clicks
        });
        driver.run_for(Duration::from_millis(2500));
        let live = driver.web_view_downloads_live(id).unwrap() as u32;
        assert!(all && count() + live == clicks, "{live} live, {heard:?}");
        heard.take()
    };
    driver
        .evaluate_js(
            id,
            r#"(() => {
            for (let i = 0; i < 50; i++) {
                const a = document.createElement('a');
                a.download = 'missed';
                a.href = '/pending/missed-' + i;
                a.click();
            }
        })()"#,
            WAIT,
        )
        .unwrap();
    let reports = settle(&mut driver, 50);
    assert!(reports.len() <= 6, "collected: {reports:?}");
    for m in &reports {
        assert!(
            m.url
                .starts_with(&format!("{}/pending/missed-", server.base)),
            "{m:?}"
        );
        assert_eq!(m.origin.as_deref(), Some(&*server.base), "{m:?}");
        assert!(m.trusted, "{m:?}");
    }
    // Another page takes over: what the last one missed is still reported.
    url.set(format!("{}/page?next", server.base));
    driver.apply(driver.core().flush());
    assert!(driver.pump_until(WAIT, |d| loaded(d, "?next")));
    assert_eq!(driver.web_view_downloads_live(id), Some(0));
    heard.take();
    driver.evaluate_js(id, DISCARD, WAIT).unwrap();
    url.set(format!("{}/page?last", server.base));
    driver.apply(driver.core().flush());
    let reports = settle(&mut driver, 40);
    assert!(
        reports
            .iter()
            .any(|m| m.reason == DownloadsMissedReason::Dropped),
        "{reports:?}"
    );
    // The app closes the view: no report comes any more.
    assert!(driver.pump_until(WAIT, |d| loaded(d, "?last")));
    driver.evaluate_js(id, DISCARD, WAIT).unwrap();
    visible.set(false);
    driver.apply(driver.core().flush());
    let before = count();
    driver.run_for(Duration::from_millis(2500));
    assert_eq!(count(), before, "{heard:?}");
    close(&mut driver, true);
}
