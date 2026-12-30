//! What a screen reader is sent, heard end to end: announcements arrive as
//! UI Automation notification events (`UiaRaiseNotificationEvent`), which
//! Narrator speaks, and a `Status` whose text changes sends no live region
//! event of its own.
//!
//! The listener is another process, as a screen reader is: UIA delivers each
//! event twice to a client in the process that raised it. The app of each
//! test runs in a child copy of the test program too, so that what UIA keeps
//! for its clients (a USER object) is not counted by the leak tests of other
//! suites.

use std::io::BufRead;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::WidgetKind;

use super::driver::Win32TestDriver;
use super::tests::{nth, serial, start, window};
use super::tests_interaction::button_named;

use windows::core::{Interface, Ref, Result, BSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation5, IUIAutomationElement, IUIAutomationEventHandler,
    IUIAutomationEventHandler_Impl, IUIAutomationNotificationEventHandler,
    IUIAutomationNotificationEventHandler_Impl, NotificationKind, NotificationProcessing,
    NotificationProcessing_ImportantAll, NotifyWinEvent, TreeScope_Subtree,
    UIA_LiveRegionChangedEventId, UIA_EVENT_ID,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, EVENT_OBJECT_LIVEREGIONCHANGED, OBJID_CLIENT,
};

/// Which part a child copy of the test program plays: `app`, or a listener
/// to the process whose id this is.
pub(super) const PART: &str = "ALU_ANNOUNCEMENTS_PART";
/// What a listener prints before each thing it hears.
const HEARD: &str = "@heard";
/// What it prints after that once it has subscribed.
const READY: &str = "\tready";

/// One event a screen reader gets from the app.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Heard {
    /// A notification: its `NotificationProcessing`, and what it says.
    Notification(i32, String),
    /// A live region changed: the element's name.
    LiveRegion(String),
}

/// The test `name` alone, in a copy of the test program.
pub(super) fn copy(name: &str, part: &str) -> Command {
    let mut child = Command::new(std::env::current_exe().unwrap());
    child
        .args([name, "--exact", "--nocapture", "--test-threads=1"])
        .env(PART, part);
    child
}

/// Run `app` in a child copy of the test program, where it is the test
/// `name` (with its path), and require it to pass.
pub(super) fn in_a_child(name: &str, app: fn()) {
    let _serial = serial();
    if std::env::var_os(PART).is_some() {
        return app();
    }
    let out = copy(name, "app").output().expect("the child test runs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    println!("{stdout}");
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "the child test failed: {stdout}\n{stderr}"
    );
}

/// A process that hears what a screen reader would of this one.
pub(super) struct Listener {
    process: Child,
    lines: mpsc::Receiver<String>,
    heard: Vec<Heard>,
}

impl Listener {
    /// Start one; it has subscribed when this returns.
    pub(super) fn start(driver: &mut Win32TestDriver) -> Self {
        let us = std::process::id().to_string();
        let mut process = copy("win32::tests_announcements::listener", &us)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the listener runs");
        let output = std::io::BufReader::new(process.stdout.take().unwrap());
        let (tell, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in output.lines().map_while(std::result::Result::ok) {
                if let Some(line) = line.strip_prefix(HEARD) {
                    let _ = tell.send(line.to_string());
                }
            }
        });
        let listener = Self {
            process,
            lines,
            heard: Vec::new(),
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while listener.lines.try_recv().as_deref() != Ok(READY) {
            assert!(Instant::now() < deadline, "the listener subscribed");
            driver.pump(Duration::from_millis(20));
        }
        listener
    }

    /// What was heard since the start, once `enough` of it was (or ten
    /// seconds passed) and half a second more, for a second delivery.
    pub(super) fn heard(
        &mut self,
        driver: &mut Win32TestDriver,
        enough: impl Fn(&[Heard]) -> bool,
    ) -> Vec<Heard> {
        let mut deadline = Instant::now() + Duration::from_secs(10);
        let mut waiting = true;
        while Instant::now() < deadline {
            driver.pump(Duration::from_millis(20));
            while let Ok(line) = self.lines.try_recv() {
                let fields: Vec<&str> = line.splitn(3, '\t').collect();
                self.heard.push(match fields[..] {
                    ["", "live", name] => Heard::LiveRegion(name.to_string()),
                    ["", how, text] => Heard::Notification(how.parse().unwrap(), text.to_string()),
                    _ => panic!("{line:?}"),
                });
            }
            if waiting && enough(&self.heard) {
                waiting = false;
                deadline = Instant::now() + Duration::from_millis(500);
            }
        }
        println!("heard by another process: {:?}", self.heard);
        self.heard.clone()
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // Not asked to end and waited for: this thread could not answer what
        // it asks of the app's windows meanwhile.
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

#[windows::core::implement(IUIAutomationNotificationEventHandler, IUIAutomationEventHandler)]
struct Handler {
    /// The process listened to.
    of: i32,
}

impl IUIAutomationNotificationEventHandler_Impl for Handler_Impl {
    fn HandleNotificationEvent(
        &self,
        sender: Ref<IUIAutomationElement>,
        _kind: NotificationKind,
        processing: NotificationProcessing,
        display: &BSTR,
        activity: &BSTR,
    ) -> Result<()> {
        // This app's announcements: other programs send notifications too,
        // and another Aluminium app's have the same activity.
        // SAFETY: a call on the live element UIA gave.
        let process = unsafe { sender.ok()?.CurrentProcessId()? };
        if process == self.of && *activity == "aluminium.announce" {
            println!("\n{HEARD}\t{}\t{display}", processing.0);
        }
        Ok(())
    }
}

impl IUIAutomationEventHandler_Impl for Handler_Impl {
    fn HandleAutomationEvent(
        &self,
        sender: Ref<IUIAutomationElement>,
        _event: UIA_EVENT_ID,
    ) -> Result<()> {
        let sender = sender.ok()?;
        // SAFETY: calls on the live element UIA gave.
        let (process, name) = unsafe { (sender.CurrentProcessId()?, sender.CurrentName()?) };
        if process == self.of {
            println!("\n{HEARD}\tlive\t{name}");
        }
        Ok(())
    }
}

/// The listener process: prints what it hears until it is ended (or the app
/// is, which closes its standard input). Without a process to listen to, as
/// in a run of all tests, there is nothing to do.
#[test]
fn listener() {
    let Some(of) = std::env::var(PART).ok().and_then(|id| id.parse().ok()) else {
        return;
    };
    // SAFETY: COM on this thread, which has no windows; in-process
    // activation and calls on live objects, released before the end.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
        {
            // IUIAutomation5 (notifications) comes from the Windows 8 class.
            let automation: IUIAutomation5 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap();
            let root = automation.GetRootElement().unwrap();
            let notifications: IUIAutomationNotificationEventHandler = Handler { of }.into();
            let events: IUIAutomationEventHandler = notifications.cast().unwrap();
            automation
                .AddNotificationEventHandler(&root, TreeScope_Subtree, None, &notifications)
                .unwrap();
            automation
                .AddAutomationEventHandler(
                    UIA_LiveRegionChangedEventId,
                    &root,
                    TreeScope_Subtree,
                    None,
                    &events,
                )
                .unwrap();
            println!("\n{HEARD}{READY}");
            let _ = std::io::stdin().read_line(&mut String::new());
            let _ = automation.RemoveAllEventHandlers();
        }
        CoUninitialize();
    }
}

/// A handler that changes a `Status` and announces the same message: the
/// screen reader is sent the announcement, once and with its priority, and
/// no live region event for the changed view.
#[test]
fn a_status_that_is_announced_too_is_sent_once() {
    let name = "win32::tests_announcements::a_status_that_is_announced_too_is_sent_once";
    in_a_child(name, || {
        let mut driver = start(window(|| {
            let text = signal("Connected".to_string());
            Column::new()
                .child(Button::new("Drop").on_click(move || {
                    text.set("Connection lost".to_string());
                    assert!(announce_with(
                        "Connection lost",
                        AnnouncementPriority::Assertive
                    ));
                }))
                .child(
                    Surface::new()
                        .a11y_role(AccessibilityRole::Status)
                        .a11y_label(move || text.get())
                        .child(Text::dynamic(move || text.get())),
                )
                .into()
        }));
        let tree = |driver: &Win32TestDriver| driver.a11y_tree().expect("UI Automation dump");
        assert!(tree(&driver).contains("status \"Connected\""));
        let mut listener = Listener::start(&mut driver);
        driver.perform(button_named(&driver, "Drop"), NativeAction::Click);
        let message = Heard::Notification(
            NotificationProcessing_ImportantAll.0,
            "Connection lost".to_string(),
        );
        let heard = listener.heard(&mut driver, |heard| !heard.is_empty());
        assert!(tree(&driver).contains("status \"Connection lost\""));
        assert_eq!(heard, std::slice::from_ref(&message));

        // A live region event of the same view would have been heard.
        let status = nth(&driver, WidgetKind::Surface, 0);
        let hwnd = driver.hwnd(status).expect("its window");
        // SAFETY: a live window of ours.
        unsafe {
            NotifyWinEvent(
                EVENT_OBJECT_LIVEREGIONCHANGED,
                hwnd,
                OBJID_CLIENT.0,
                CHILDID_SELF as i32,
            )
        };
        let live = Heard::LiveRegion("Connection lost".to_string());
        let heard = listener.heard(&mut driver, |heard| heard.contains(&live));
        assert_eq!(heard, [message, live]);
    });
}
