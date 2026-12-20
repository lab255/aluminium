//! Screenshots of the appliance kinds for review: not a test. Run with
//! `ALUMINIUM_NATIVE_SCENARIO=screenshots ALUMINIUM_SCREENSHOT_DIR=<dir>`
//! from a shell that may record the screen; writes `popover.png`,
//! `web-view.png`, `status-menu.png`, and the hosted sidebar layout with
//! its icon-only toolbar as `sidebar-light.png` and `sidebar-dark.png`
//! there. The menu is its own
//! window, so `status-menu.png` is the whole screen: crop it to the menu
//! (and the status item) before sharing it.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::NonNull;
use std::time::Duration;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{Edge, Icon, WindowAppearance, WindowId};
use aluminium_macos::MacosTestDriver;
use block2::StackBlock;
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSRunLoop, NSRunLoopCommonModes, NSTimer};

use super::common::{driver, find_text};

pub fn run() -> i32 {
    let Some(dir) = std::env::var_os("ALUMINIUM_SCREENSHOT_DIR").map(PathBuf::from) else {
        eprintln!("set ALUMINIUM_SCREENSHOT_DIR");
        return 2;
    };
    let _ = std::fs::create_dir_all(&dir);
    let ok = [
        popover(&dir),
        web_view(&dir),
        status_menu(&dir),
        sidebar(&dir, WindowAppearance::Light, "sidebar-light.png"),
        sidebar(&dir, WindowAppearance::Dark, "sidebar-dark.png"),
    ];
    if ok.iter().all(|&ok| ok) {
        0
    } else {
        1
    }
}

fn front(driver: &mut MacosTestDriver) {
    let mtm = MainThreadMarker::new().expect("main thread");
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    let window = driver.window(WindowId(1)).expect("window");
    window.center();
    window.makeKeyAndOrderFront(None);
    driver.run_for(Duration::from_millis(600));
}

fn capture_window(driver: &MacosTestDriver, path: &Path) -> bool {
    let number = driver.window(WindowId(1)).expect("window").windowNumber();
    let status = Command::new("screencapture")
        .args(["-o", "-x", &format!("-l{number}")])
        .arg(path)
        .status();
    let ok = status.is_ok_and(|s| s.success()) && path.exists();
    eprintln!("{}: {}", path.display(), if ok { "ok" } else { "FAILED" });
    ok
}

/// A mail-style window: a sidebar pane (`Pane::sidebar`, hosted in an
/// `NSSplitViewController`), content, and a toolbar with the sidebar
/// toggle, an action and a search field.
fn sidebar(dir: &Path, appearance: WindowAppearance, name: &str) -> bool {
    let app = App::new().window(
        Window::new("Mailboxes", || {
            let mut mailboxes = Column::new().padding(12.0).gap(6.0);
            for name in ["Inbox", "Drafts", "Sent", "Archive", "Trash"] {
                mailboxes = mailboxes.child(Text::new(name));
            }
            SplitView::new()
                .pane(Pane::new(mailboxes).size(220.0).collapsible().sidebar())
                .pane(Pane::new(
                    Column::new()
                        .padding(20.0)
                        .gap(8.0)
                        .child(Text::new("Inbox").bold())
                        .child(Text::new("No message selected")),
                ))
                .into()
        })
        .style(WindowStyle::Unified)
        .appearance(appearance)
        .size(800.0, 500.0)
        .toolbar(|| {
            Toolbar::new()
                .item(
                    ToolbarItem::button("Sidebar")
                        .icon(Icon::Sidebar)
                        .placement(ToolbarPlacement::Navigation),
                )
                .item(ToolbarItem::flexible_space())
                .item(ToolbarItem::button("New Message").icon(Icon::Add))
                .item(ToolbarItem::search("Search"))
        }),
    );
    let mut driver = driver(app);
    front(&mut driver);
    capture_window(&driver, &dir.join(name))
}

fn popover(dir: &Path) -> bool {
    let app = App::new().window(
        Window::new("Appliance", || {
            let anchor = FocusHandle::new();
            let a = anchor.clone();
            Column::new()
                .padding(24.0)
                .gap(12.0)
                .child(Text::new("vm-ubuntu-24 · running"))
                .child(
                    Button::new("Details…")
                        .focus_handle(&anchor)
                        .on_click(move || {
                            Popover::new(|| {
                                Column::new()
                                    .gap(8.0)
                                    .child(Text::new("vm-ubuntu-24").bold())
                                    .child(Text::new("4 vCPU · 8 GB · 2 h 14 min"))
                                    .child(TextInput::new().placeholder("Rename"))
                                    .into()
                            })
                            .anchor(&a)
                            .edge(Edge::Bottom)
                            .show();
                        }),
                )
                .child(Spacer::new())
                .into()
        })
        .size(420.0, 300.0),
    );
    let mut driver = driver(app);
    front(&mut driver);
    let details = find_text(&driver, "Details…");
    driver.perform(details, NativeAction::Click);
    driver.run_for(Duration::from_millis(600));
    capture_window(&driver, &dir.join("popover.png"))
}

fn web_view(dir: &Path) -> bool {
    // A temporary directory, which WebKit's content process may read.
    let page = std::env::temp_dir().join(format!("aluminium-shot-{}.html", std::process::id()));
    let html = r#"<!doctype html><html><head><meta charset="utf-8"><title>Console</title>
<style>
  :root { color-scheme: light dark; }
  body { font: 14px -apple-system, sans-serif; margin: 24px; }
  code { background: rgba(127,127,127,.15); padding: 2px 6px; border-radius: 4px; }
</style></head><body>
<h2>Appliance console</h2>
<p>A local page in a <code>WKWebView</code>. Messages:</p>
<ul id="log"></ul>
<script>
  window.aluminium.onmessage = function (m) {
    var li = document.createElement('li'); li.textContent = 'host → page: ' + m;
    document.getElementById('log').appendChild(li);
  };
  window.aluminium.postMessage('ready');
</script></body></html>"#;
    std::fs::write(&page, html).expect("page");
    let url = format!("file://{}", page.display());
    let handle = WebViewHandle::new();
    let h = handle.clone();
    let title = signal(String::new());
    let app = App::new().window(
        Window::new("Web view", move || {
            let h2 = h.clone();
            Column::new()
                .child(
                    Row::new()
                        .padding(8.0)
                        .gap(8.0)
                        .child(Button::new("Post hello").on_click(move || {
                            h2.post_message("hello from Rust");
                        }))
                        .child(Text::dynamic(move || format!("title: {}", title.get()))),
                )
                .child(
                    WebView::new(url.clone())
                        .handle(&h)
                        .on_title_changed(move |t| title.set(t)),
                )
                .into()
        })
        .size(520.0, 360.0),
    );
    let mut driver = driver(app);
    front(&mut driver);
    let loaded = driver.pump_until(Duration::from_secs(15), |_| {
        !title.get_untracked().is_empty()
    });
    eprintln!("web view loaded: {loaded}");
    let post = find_text(&driver, "Post hello");
    driver.perform(post, NativeAction::Click);
    driver.run_for(Duration::from_millis(800));
    let ok = capture_window(&driver, &dir.join("web-view.png"));
    let _ = std::fs::remove_file(page);
    ok
}

/// The status item's menu, captured from inside its tracking loop. The
/// whole screen is captured, as the menu is its own window.
fn status_menu(dir: &Path) -> bool {
    let app = App::new()
        .status_item(|| {
            StatusItem::new("Appliance")
                .icon(Icon::Cloud)
                .tooltip("Local VMs")
                .menu(
                    Menu::new("")
                        .item(MenuItem::new("vm-ubuntu-24 · running", || {}))
                        .item(MenuItem::new("vm-debian · stopped", || {}).enabled(false))
                        .separator()
                        .item(MenuItem::new("Open Console…", || {}))
                        .separator()
                        .item(MenuItem::role(MenuRole::Quit)),
                )
        })
        .window(Window::new("Host", || Text::new("host").into()).size(200.0, 80.0));
    let mut driver = driver(app);
    let path = dir.join("status-menu.png");
    let id = driver.status_item_ids()[0];
    let item = driver.status_item(id).expect("status item");
    let mtm = MainThreadMarker::new().expect("main thread");
    let menu = item.menu(mtm).expect("menu");
    let button = item.button(mtm).expect("button");
    let target = path.clone();
    let shoot = StackBlock::new(move |timer: NonNull<NSTimer>| {
        // SAFETY: the timer is alive while its block runs.
        unsafe { timer.as_ref() }.invalidate();
        let _ = Command::new("screencapture")
            .args(["-x"])
            .arg(&target)
            .status();
        menu.cancelTrackingWithoutAnimation();
    })
    .copy();
    // SAFETY: the block takes the timer; the mode is a Foundation constant;
    // `performClick:` takes a nullable sender and runs the menu's loop.
    unsafe {
        let timer = NSTimer::timerWithTimeInterval_repeats_block(0.8, false, &shoot);
        NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
        button.performClick(None);
    }
    driver.run_for(Duration::from_millis(300));
    let ok = path.exists();
    eprintln!("{}: {}", path.display(), if ok { "ok" } else { "FAILED" });
    ok
}
